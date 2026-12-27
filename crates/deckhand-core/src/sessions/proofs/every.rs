//! Every order of a few steps with a few tabs and panes, beside lists that anybody can check by eye: which strips there are on each
//! side, which tabs are in each, and which of them one who looks at it sees. **Each viewer has lists of their own,** and each is
//! judged by itself. Up to six steps for the window alone, and up to four with somebody at a browser beside it.
//!
//! From each state that can be reached, every step is tried once. Two states are the same if only the names in them differ,
//! or how large the panes are. **Left out, because the code doesn't look at them there:** left (like up) and down (like
//! right), a preview, the room and the shares (`super::rooms` has these).

use std::collections::{BTreeMap, HashMap};

use deckhand_protocol::id::{ClientId, Seq};

use super::*;
use crate::{
    engine::UnitNo,
    sessions::{
        membership::{By, Numbers, Tabs, Whole},
        repair::All,
        sight::{Covers, Shown},
    },
};

/// How large it gets: so many tabs, and so many panes on each side.
#[derive(Debug, Clone, Copy)]
struct Most {
    tabs: usize,
    panes: usize,
}

struct Next(u64);
impl Numbers for Next {
    fn pane(&mut self) -> PaneId {
        self.0 += 1;
        PaneId::here(self.0)
    }
    fn split(&mut self) -> SplitId {
        self.0 += 1;
        SplitId::here(self.0)
    }
    fn has_given(&self, pane: PaneId) -> bool {
        pane.local.get() <= self.0
    }
    fn has_given_split(&self, split: SplitId) -> bool {
        split.local.get() <= self.0
    }
}

// ---- the lists

#[derive(Debug, Clone, PartialEq)]
struct Strip {
    pane: PaneId,
    tabs: Vec<TabId>,
    shows: Option<TabId>,
}
/// As one viewer sees it.
#[derive(Debug, Clone, PartialEq)]
struct Lists {
    /// Of the main side, and of the files.
    sides: [Vec<Strip>; 2],
    /// The panes, the last used one last.
    recent: Vec<PaneId>,
    /// The tabs that stay, in their order, and behind them all others.
    stay: Vec<TabId>,
    rest: Vec<TabId>,
    covers: Covers,
}
/// What the lists have to know of a step.
#[derive(Debug, Clone, Copy)]
struct Of<'a> {
    by: By,
    /// Whoever sees these lists has done it.
    is_own: bool,
    tabs: &'a Tabs,
    /// The name that a new pane gets.
    made: PaneId,
    /// The pane next to the one that is taken apart. (The lists don't say which of its two neighbours that is: `super::rooms` does.)
    beside: Option<PaneId>,
}
impl Of<'_> {
    fn by_agent(&self) -> bool {
        matches!(self.by, By::Agent(_))
    }
    /// v1: "Tabs stay within their own set". Only a document can be in both.
    fn can_be(&self, tab: TabId, side: usize) -> bool {
        match self.tabs.known[&tab].kind {
            _ if self.tabs.atlas => side == 0,
            Kind::Doc => true,
            Kind::Changes => side == 1,
            _ => side == 0,
        }
    }
}
impl Lists {
    fn of(layout: &Layout, sight: &Sight, tabs: &Tabs) -> Self {
        let strips = |side| layout.panes_of(side).map(|pane| Strip { pane, tabs: layout.strip(pane).collect(), shows: sight.shows(pane) }).collect();
        let (stay, rest) = layout.tabs.iter().map(|member| member.tab).partition(|tab| tabs.known[tab].stays);
        Self { sides: [strips(Side::Main), strips(Side::Files)], recent: sight.panes.iter().map(|it| it.pane).collect(), stay, rest, covers: sight.covers }
    }
    fn side_of(&self, pane: PaneId) -> usize {
        self.sides.iter().position(|side| side.iter().any(|strip| strip.pane == pane)).expect("it is there")
    }
    fn strips(&self) -> impl Iterator<Item = &Strip> {
        self.sides.iter().flatten()
    }
    fn strip(&mut self, pane: PaneId) -> &mut Strip {
        self.sides.iter_mut().flatten().find(|strip| strip.pane == pane).expect("it is there")
    }
    fn with(&self, tab: TabId) -> PaneId {
        self.strips().find(|strip| strip.tabs.contains(&tab)).expect("it is there").pane
    }
    fn latest(&self, side: usize) -> Option<PaneId> {
        self.recent.iter().rev().copied().find(|pane| self.sides[side].iter().any(|strip| strip.pane == *pane))
    }
    fn in_front(&self) -> Option<TabId> {
        self.strips().find(|strip| Some(&strip.pane) == self.recent.last())?.shows
    }
    fn uses(&mut self, pane: PaneId) {
        self.recent.retain(|other| *other != pane);
        self.recent.push(pane);
    }

    /// The next one takes its place, or the one before.
    fn take(&mut self, tab: TabId) {
        let pane = self.with(tab);
        let strip = self.strip(pane);
        let at = strip.tabs.iter().position(|other| *other == tab).unwrap();
        strip.tabs.remove(at);
        if strip.shows == Some(tab) {
            strip.shows = strip.tabs.get(at).or(strip.tabs.last()).copied();
        }
    }
    fn put(&mut self, tab: TabId, pane: PaneId, index: Option<u32>, front: Front) {
        let Self { sides, stay, rest, .. } = self;
        let strip = sides.iter_mut().flatten().find(|strip| strip.pane == pane).expect("it is there");
        let first = strip.tabs.iter().filter(|tab| stay.contains(tab)).count();
        let at = match stay.iter().position(|other| *other == tab) {
            Some(rank) => strip.tabs.iter().filter(|other| stay[..rank].contains(other)).count(),
            None => index.map_or(strip.tabs.len(), |index| index as usize).clamp(first, strip.tabs.len()),
        };
        strip.tabs.insert(at, tab);
        // Among all others it stands right before the next one of its strip, or right behind the one before it. Alone in its pane it is the
        // last, and with only such as stay the first.
        if !stay.contains(&tab) {
            rest.retain(|other| *other != tab);
            let place = |at: usize| rest.iter().position(|other| Some(other) == strip.tabs.get(at));
            let behind = at.checked_sub(1).and_then(place).map(|before| before + 1);
            let place = place(at + 1).or(behind).unwrap_or(if strip.tabs.len() == 1 { rest.len() } else { 0 });
            rest.insert(place, tab);
        }
        if strip.shows.is_none() || front != Front::Behind {
            strip.shows = Some(tab);
        }
        if front == Front::Keys {
            self.uses(pane);
        }
    }
    /// Where one more belongs, for whoever does it.
    fn meant(&self, to: To, of: Of<'_>) -> To {
        let To::Side(side) = to else { return to };
        let side = if of.tabs.atlas { Side::Main } else { side };
        let own = if let By::Agent(Some(tab)) = of.by { Some(self.with(tab)).filter(|pane| self.side_of(*pane) == side as usize) } else { None };
        own.or(self.latest(side as usize)).map_or(To::Side(side), |pane| To::Pane { pane, index: None })
    }
    /// Nothing, if this tab can't go there.
    fn place(&mut self, tab: TabId, to: To, of: Of<'_>) -> Option<(PaneId, Option<u32>)> {
        let side = match to {
            To::Side(side) => side as usize,
            To::Pane { pane, .. } | To::Edge { pane, .. } => self.side_of(pane),
        };
        let was = self.strips().find(|strip| strip.tabs.contains(&tab)).map(|strip| self.side_of(strip.pane));
        if !of.can_be(tab, side) || was.is_some_and(|was| was != side) && !matches!(of.by, By::User(_)) {
            return None;
        }
        let at = match to {
            To::Pane { pane, index } => return Some((pane, index)),
            To::Side(_) => 0,
            To::Edge { pane, at } => {
                let place = self.sides[side].iter().position(|strip| strip.pane == pane).unwrap();
                place + usize::from(matches!(at, Direction::Right | Direction::Down))
            }
        };
        self.sides[side].insert(at, Strip { pane: of.made, tabs: vec![], shows: None });
        self.recent.insert(0, of.made);
        Some((of.made, None))
    }

    /// What comes of it. Nothing, if it is refused, or if an agent would take the place of whoever sees this.
    fn after(&self, step: &Change, of: Of<'_>) -> Option<Self> {
        let now = match step {
            Change::Join(pane) => self.joined(*pane, of.beside?),
            _ => self.done(step, of)?,
        };
        let now = Self { covers: now.covers_after(self, step, of), ..now };
        let is_right = match step {
            Change::Close(closes) => self.loses_only(&closes.tabs, &now),
            _ => !of.by_agent() || (self.in_front().is_none() || now.in_front() == self.in_front()) && now.covers == self.covers,
        };
        is_right.then_some(now)
    }
    /// Whoever closes something: a strip that is left shows what it showed, unless that is gone. Who had their keyboard in one that is left
    /// has it there, and one that covered others does, if there is another.
    fn loses_only(&self, closed: &[TabId], now: &Self) -> bool {
        let is_left = |pane: &PaneId| now.strips().any(|strip| strip.pane == *pane && !strip.tabs.is_empty());
        let shows = |strip: &Strip| now.strips().find(|other| other.pane == strip.pane).is_none_or(|other| other.shows == strip.shows || strip.shows.is_some_and(|tab| closed.contains(&tab)));
        let covers = [0, 1].map(|side| self.covers[side].filter(|pane| is_left(pane) && now.sides[side].len() > 1));
        let keys = self.recent.last().filter(|pane| is_left(pane));
        self.strips().all(shows) && keys.is_none_or(|keys| now.recent.last() == Some(keys)) && covers == now.covers
    }
    fn done(&self, step: &Change, of: Of<'_>) -> Option<Self> {
        let mut now = self.clone();
        let own = |front: Front| if of.is_own { front } else { Front::Behind };
        match step {
            Change::New { tab, to, front, row, .. } => {
                now.stay.extend(row.stays.then_some(*tab));
                let (pane, index) = now.place(*tab, *to, of)?;
                now.put(*tab, pane, index, own(*front));
            }
            Change::Move { tab, to, front } => {
                let from = self.with(*tab);
                if matches!(to, To::Edge { pane, .. } if *pane == from) && now.strip(from).tabs.len() == 1 {
                    return None;
                }
                let shown = now.strip(from).shows;
                let (pane, index) = now.place(*tab, *to, of)?;
                now.take(*tab);
                // The keyboard goes with its tab. Only whoever does it can say that it stays.
                let stays = own(*front) == Front::Beside;
                let front = if self.in_front() == Some(*tab) && !stays { Front::Keys } else { own(*front) };
                now.put(*tab, pane, index, front);
                if pane == from && front == Front::Behind {
                    now.strip(pane).shows = shown;
                }
                // (it is where it was)
                if self.strips().any(|strip| strip.pane == pane && strip.tabs == now.strip(pane).tabs) {
                    now.rest = self.rest.clone();
                }
            }
            Change::Close(closes) => {
                closes.tabs.iter().for_each(|tab| now.take(*tab));
                [&mut now.stay, &mut now.rest].into_iter().for_each(|tabs| tabs.retain(|tab| !closes.tabs.contains(tab)));
            }
            Change::Show { tab, keys } => {
                let pane = now.with(*tab);
                if of.is_own {
                    now.strip(pane).shows = Some(*tab);
                }
                if of.is_own && *keys {
                    now.uses(pane);
                }
            }
            Change::Focus(pane) if of.is_own => now.uses(*pane),
            Change::Focus(_) => {}
            Change::Zoom { pane, on } => {
                let side = now.side_of(*pane);
                if *on && now.sides[side].len() == 1 {
                    return None;
                }
                if *on && of.is_own {
                    now.uses(*pane);
                }
            }
            other => unreachable!("{other:?} isn't tried here"),
        }
        now.tidied(self);
        Some(now)
    }
    fn joined(&self, pane: PaneId, beside: PaneId) -> Self {
        let mut now = self.clone();
        let had_keys = self.latest(self.side_of(pane)) == Some(pane);
        let strips = &mut now.sides[self.side_of(pane)];
        let place = |of: PaneId| strips.iter().position(|strip| strip.pane == of).expect("both are on one side");
        assert_eq!(place(pane).abs_diff(place(beside)), 1, "{beside} isn't next to {pane}");
        let gone = strips.remove(place(pane));
        gone.tabs.iter().for_each(|tab| now.put(*tab, beside, None, Front::Behind));
        now.strip(beside).shows = gone.shows;
        // (it has the other one's place among those that were used only if that had the keyboard)
        now.recent.retain(|used| *used != if had_keys { beside } else { pane });
        now.recent.iter_mut().filter(|used| **used == pane).for_each(|used| *used = beside);
        now
    }
    /// No strip is empty, but for the only one of the main side. And the keyboard is with a tab.
    fn tidied(&mut self, was: &Self) {
        let keys = *self.recent.last().unwrap();
        self.sides[1].retain(|strip| !strip.tabs.is_empty());
        let last = self.sides[0].last().unwrap().clone();
        self.sides[0].retain(|strip| !strip.tabs.is_empty());
        if self.sides[0].is_empty() {
            self.sides[0].push(last);
        }
        let there: Vec<_> = self.strips().map(|strip| (strip.pane, strip.tabs.is_empty())).collect();
        self.recent.retain(|pane| there.iter().any(|(other, _)| other == pane));
        if !there.contains(&(keys, false)) {
            let with_tabs = |strips: &[Strip]| strips.iter().filter(|strip| !strip.tabs.is_empty()).map(|strip| strip.pane).collect::<Vec<_>>();
            let own = if self.strips().any(|strip| strip.pane == keys) { self.side_of(keys) } else { was.side_of(keys) };
            let latest = |among: Vec<PaneId>| self.recent.iter().rev().copied().find(|pane| among.contains(pane));
            let next = latest(with_tabs(&self.sides[own])).or_else(|| latest(with_tabs(&self.sides[1 - own])));
            next.into_iter().for_each(|pane| self.uses(pane));
        }
    }
    fn covers_after(&self, was: &Self, step: &Change, of: Of<'_>) -> Covers {
        let names = |lists: &Self, side: usize| lists.sides[side].iter().map(|strip| strip.pane).collect::<Vec<_>>();
        [0, 1].map(|side| match step {
            Change::Zoom { pane, on } if of.is_own && self.side_of(*pane) == side => on.then_some(*pane),
            _ => {
                let covered = was.covers[side].filter(|_| self.sides[side].len() > 1 && self.latest(side) == was.covers[side]);
                // (whoever changes the panes gets the others back. What closes only goes)
                covered.filter(|_| !of.is_own || of.by_agent() || matches!(step, Change::Close(_)) || names(self, side) == names(was, side))
            }
        })
    }
}

// ---- the search

const BROWSER: Viewer = Viewer::Client(ClientId(7));

#[derive(Debug, Clone)]
struct State {
    whole: Whole,
    tabs: Tabs,
}
impl State {
    fn new(atlas: bool, viewers: &[Viewer]) -> Self {
        let pane = PaneId::here(1);
        let sight = Sight { panes: vec![Shown { pane, tab: None }], covers: Covers::default() };
        let whole = Whole { layout: Layout::empty(pane), sights: viewers.iter().map(|viewer| (*viewer, sight.clone())).collect() };
        Self { whole, tabs: Tabs { atlas, ..Tabs::default() } }
    }
    /// The same with names that go by the place. Two states with the same letters are the same.
    fn named(self) -> (Vec<u8>, Self) {
        let Self { whole: Whole { mut layout, mut sights }, tabs } = self;
        let panes: Vec<_> = layout.panes().collect();
        let order: Vec<_> = layout.tabs.iter().map(|member| member.tab).collect();
        let pane = |id: PaneId| PaneId::here(panes.iter().position(|other| *other == id).unwrap() as u64 + 1);
        let tab = |id: TabId| TabId::here(order.iter().position(|other| *other == id).unwrap() as u64 + 1);

        layout.tabs.iter_mut().for_each(|member| (member.tab, member.pane) = (tab(member.tab), pane(member.pane)));
        let mut next = (1..).map(SplitId::here);
        for tree in [Some(&mut layout.main), layout.files.as_mut()].into_iter().flatten() {
            tree.split_ids_mut().for_each(|split| *split = next.next().unwrap());
            tree.even_out();
            tree.panes_mut().for_each(|id| *id = pane(*id));
        }
        for (_, sight) in &mut sights {
            sight.panes.iter_mut().for_each(|it| *it = Shown { pane: pane(it.pane), tab: it.tab.map(tab) });
            sight.covers = sight.covers.map(|covers| covers.map(pane));
        }
        let known: BTreeMap<_, _> = order.iter().map(|id| (tab(*id), tabs.known[id])).collect();

        let id = |id: Seq| id.get() as u8;
        let shape = |tree: &Tree| tree.shape().map(|split| split.map_or(b'p', |across| if across { b'a' } else { b'd' })).collect::<Vec<_>>();
        let mut letters = shape(&layout.main);
        letters.push(b'/');
        letters.extend(layout.files.iter().flat_map(shape));
        letters.push(b'/');
        letters.extend(layout.tabs.iter().zip(known.values()).flat_map(|(member, what)| [id(member.pane.local), u8::from(what.stays), what.kind as u8]));
        for (_, sight) in &sights {
            letters.push(b'/');
            letters.extend(sight.panes.iter().flat_map(|it| [id(it.pane.local), it.tab.map_or(0, |tab| id(tab.local))]));
            letters.extend(sight.covers.iter().map(|pane| pane.map_or(0, |pane| id(pane.local))));
        }
        (letters, Self { whole: Whole { layout, sights }, tabs: Tabs { known, ..tabs } })
    }
    /// (The first name that is given is the pane's.)
    fn after(&self, step: &Change, by: By) -> Result<Self, Refusal> {
        let mut tabs = self.tabs.clone();
        if let Change::New { tab, row, .. } = step {
            tabs.known.insert(*tab, row.what());
        }
        let whole = self.whole.after(&tabs, step, by, None, &mut Next(20))?;
        if let Change::Close(closes) = step {
            tabs.known.retain(|tab, _| !closes.tabs.contains(tab));
        }
        Ok(Self { whole, tabs })
    }
    /// What everybody sees, each by themselves.
    fn lists(&self) -> Vec<Lists> {
        self.whole.sights.iter().map(|(_, sight)| Lists::of(&self.whole.layout, sight, &self.tabs)).collect()
    }
    /// What they should see after it. Nothing, if it is to be refused.
    fn should(&self, lists: &[Lists], step: &Change, by: By) -> Option<Vec<Lists>> {
        let mut tabs = self.tabs.clone();
        if let Change::New { tab, row, .. } = step {
            tabs.known.insert(*tab, row.what());
        }
        let beside = if let Change::Join(pane) = step { self.whole.layout.beside(*pane) } else { None };
        let doer = if let By::User(viewer) = by { viewer } else { Viewer::Window };
        let of = |viewer| Of { by, is_own: viewer == doer, tabs: &tabs, made: PaneId::here(21), beside };
        let own = self.whole.sights.iter().position(|(viewer, _)| *viewer == doer).unwrap();
        let mut step = step.clone();
        if let Change::New { to, .. } | Change::Move { to, .. } = &mut step {
            *to = lists[own].meant(*to, of(doer));
        }
        self.whole.sights.iter().zip(lists).map(|((viewer, _), lists)| lists.after(&step, of(*viewer))).collect()
    }

    /// All that somebody can do to it.
    fn steps(&self, most: Most) -> Vec<Change> {
        let layout = &self.whole.layout;
        let (panes, tabs): (Vec<_>, Vec<_>) = (layout.panes().collect(), layout.tabs.iter().map(|member| member.tab).collect());
        // `leaves`: the pane that goes with this, and makes room for one more
        let ways = |leaves: Option<PaneId>| {
            let mut places = vec![To::Side(Side::Main), To::Side(Side::Files)];
            for pane in &panes {
                places.extend([None, Some(0), Some(1), Some(2)].map(|index| To::Pane { pane: *pane, index }));
                let side = layout.side_of(*pane).unwrap();
                let left = layout.panes_of(side).filter(|pane| Some(*pane) != leaves).count();
                places.extend([Direction::Right, Direction::Up].into_iter().filter(|_| left < most.panes).map(|at| To::Edge { pane: *pane, at }));
            }
            places.into_iter().flat_map(|to| [Front::Behind, Front::Shown, Front::Beside, Front::Keys].map(|front| (to, front))).collect::<Vec<_>>()
        };
        let mut steps = vec![];
        if tabs.len() < most.tabs {
            for (kind, stays) in [(Kind::Shell, false), (Kind::Shell, true), (Kind::Doc, false), (Kind::Changes, false)] {
                let row = a_tab(SessionId::here(1), kind, stays);
                steps.extend(ways(None).into_iter().map(|(to, front)| Change::New { tab: TabId::here(9), row: row.clone(), to, front, preview: false }));
            }
        }
        for tab in &tabs {
            let leaves = layout.pane_of(*tab).filter(|pane| layout.strip(*pane).count() == 1);
            steps.extend(ways(leaves).into_iter().map(|(to, front)| Change::Move { tab: *tab, to, front }));
            steps.extend([false, true].map(|keys| Change::Show { tab: *tab, keys }));
            steps.push(Change::Close(closes([*tab], None)));
        }
        for pane in panes {
            steps.extend([Change::Join(pane), Change::Focus(pane), Change::Zoom { pane, on: true }, Change::Zoom { pane, on: false }]);
        }
        steps.push(Change::Close(closes(tabs, Some(SessionId::here(1)))));
        steps
    }
}

fn closes(tabs: impl IntoIterator<Item = TabId>, session: Option<SessionId>) -> Closes {
    Closes { tabs: tabs.into_iter().collect(), session, comments: None, after: UnitNo::default() }
}

fn kind(step: &Change) -> &'static str {
    match step {
        Change::New { .. } => "new",
        Change::Close(_) => "close",
        Change::Move { .. } => "move",
        Change::Join(_) => "join",
        Change::Show { .. } => "show",
        Change::Focus(_) => "focus",
        Change::Zoom { .. } => "zoom",
        Change::Share { .. } | Change::EvenOut(_) | Change::Keep(_) => "not tried here",
    }
}

#[derive(Default)]
struct Tried {
    found: HashMap<Vec<u8>, (State, u64)>,
    /// So many orders end with a step from here, and so many of those are refused.
    orders: u64,
    refused: u64,
    /// Steps that were looked at.
    steps: u64,
    /// Which kinds of step were done, and which were refused: the user's, and an agent's.
    kinds: BTreeSet<(&'static str, bool, bool)>,
}
impl Tried {
    fn reach(&mut self, state: State, orders: u64) {
        let (letters, state) = state.named();
        self.found.entry(letters).or_insert((state, 0)).1 += orders;
    }
    /// `goes_on`: there are steps after this one.
    fn from(&mut self, state: &State, orders: u64, most: Most, goes_on: bool) {
        let lists = state.lists();
        let users = state.whole.sights.iter().map(|(viewer, _)| By::User(*viewer));
        let all: Vec<_> = users.chain([By::Agent(state.whole.layout.tabs.first().map(|member| member.tab))]).collect();
        for (step, by) in state.steps(most).iter().flat_map(|step| all.iter().map(move |by| (step, *by))) {
            let (done, should) = (state.after(step, by), state.should(&lists, step, by));
            let is_right = done.as_ref().ok().map(State::lists) == should && done.as_ref().is_ok_and(|now| now.whole.check(&now.tabs).is_ok()) == done.is_ok();
            assert!(is_right, "{step:?} by {by:?}, from\n{lists:#?}\ncomes to\n{:#?}\nand should to\n{should:#?}", done.as_ref().map(State::lists));
            (self.steps, self.orders) = (self.steps + 1, self.orders + orders);
            self.kinds.insert((kind(step), matches!(by, By::Agent(_)), done.is_ok()));
            match done {
                Ok(now) if goes_on => self.reach(now, orders),
                Ok(_) => {}
                Err(_) => self.refused += orders,
            }
        }
        // The core starts anew. What is stored is right, so nothing is changed, nothing covers anything, and nobody else is there: who
        // comes then has what the window has.
        let (_, window) = &state.whole.sights[0];
        let stored = Session { atlas: state.tabs.atlas, files_only: false, works_in: None, unkept: false, created: None, layout: state.whole.layout.clone(), shown: window.panes.clone() };
        assert_eq!(All::default().mended(&stored, &state.tabs, &mut Next(20)), stored);
        (self.steps, self.orders) = (self.steps + 1, self.orders + orders);
        if goes_on {
            let sight = Sight { panes: stored.shown, covers: Covers::default() };
            let sights = state.whole.sights.iter().map(|(viewer, _)| (*viewer, sight.clone())).collect();
            self.reach(State { whole: Whole { layout: stored.layout, sights }, tabs: state.tabs.clone() }, orders);
        }
    }
    fn join(&mut self, other: Self) {
        for (letters, (state, orders)) in other.found {
            self.found.entry(letters).or_insert((state, 0)).1 += orders;
        }
        (self.orders, self.refused, self.steps) = (self.orders + other.orders, self.refused + other.refused, self.steps + other.steps);
        self.kinds.extend(other.kinds);
    }
}

fn every_order(from: State, most: Most, of: usize, threads: usize) -> Tried {
    let mut all = Tried::default();
    let viewers = from.whole.sights.len();
    all.reach(from, 1);
    let mut from: BTreeSet<Vec<u8>> = BTreeSet::new();
    for step in 1..=of {
        from.extend(all.found.keys().cloned());
        let now: Vec<_> = std::mem::take(&mut all.found).into_values().collect();
        std::thread::scope(|scope| {
            let parts = now.chunks(now.len().div_ceil(threads)).map(|part| {
                scope.spawn(move || {
                    let mut tried = Tried::default();
                    part.iter().for_each(|(state, orders)| tried.from(state, *orders, most, step < of));
                    tried
                })
            });
            parts.collect::<Vec<_>>().into_iter().for_each(|part| all.join(part.join().unwrap()));
        });
    }
    println!("{viewers} viewers, {most:?}: {} orders of up to {of} steps ({} end with a refusal): {} steps, from {} states", all.orders, all.refused, all.steps, from.len());
    all
}
fn assert_kinds(tried: &Tried) {
    // With ids that are there the user is never refused these.
    let never_refused = ["close", "show", "focus"];
    for kind in ["new", "move", "close", "join", "show", "focus", "zoom"] {
        for by_agent in [false, true] {
            assert!(tried.kinds.contains(&(kind, by_agent, true)), "{kind} by an agent: {by_agent}");
            let never = kind == "close" || !by_agent && never_refused.contains(&kind);
            assert_eq!(tried.kinds.contains(&(kind, by_agent, false)), !never, "{kind} by an agent: {by_agent} is refused");
        }
    }
}

const WINDOW: [Viewer; 1] = [Viewer::Window];
const BOTH: [Viewer; 2] = [Viewer::Window, BROWSER];
/// Four tabs: one that stays and another beside it, one below them that covers these, and a file.
fn full(viewers: &[Viewer]) -> State {
    let new = |tab, to, kind, stays| Change::New { tab: TabId::here(tab), row: a_tab(SessionId::here(1), kind, stays), to, front: Front::Keys, preview: false };
    let below = To::Edge { pane: PaneId::here(1), at: Direction::Down };
    let shell = Kind::Shell;
    let steps = [new(1, To::Side(Side::Main), shell, true), new(2, To::Side(Side::Main), shell, false), new(3, To::Side(Side::Files), Kind::Doc, false), new(4, below, shell, false)];
    let zooms = |state: &State| Change::Zoom { pane: state.whole.layout.pane_of(TabId::here(4)).unwrap(), on: true };
    let does = |state: State, step: &Change| {
        // (each step has names of its own)
        let named = |state: State| state.named().1;
        named(state.after(step, By::User(Viewer::Window)).unwrap())
    };
    let mut state = State::new(false, viewers);
    for step in &steps {
        state = does(state, step);
    }
    // (their names go by the place now)
    let zoom = zooms(&state);
    does(state, &zoom)
}

#[test]
fn every_order_of_a_few_steps_does_what_the_lists_say() {
    let most = Most { tabs: 4, panes: 3 };
    assert_kinds(&every_order(State::new(false, &WINDOW), most, 3, 2));
    assert_kinds(&every_order(full(&WINDOW), most, 2, 2));
    every_order(State::new(true, &WINDOW), most, 3, 2);
}
/// The one does something, and the other's place stays as it was, or follows what has become of the tabs.
#[test]
fn every_order_with_two_who_look_leaves_each_their_own_place() {
    let most = Most { tabs: 3, panes: 2 };
    let mut tried = every_order(State::new(false, &BOTH), most, 3, 2);
    tried.join(every_order(full(&BOTH), Most { tabs: 4, panes: 3 }, 1, 2));
    assert_kinds(&tried);
}
/// `cargo test --release -p deckhand-core --all-features --lib -- --ignored --nocapture every_order_of_six`
#[test]
#[ignore = "the same for long: minutes in a release build"]
fn every_order_of_six_steps_does_what_the_lists_say() {
    assert_kinds(&every_order(State::new(false, &WINDOW), Most { tabs: 4, panes: 3 }, 6, 6));
}
/// The same way, `every_order_of_four_steps`.
#[test]
#[ignore = "the same for long: minutes in a release build"]
fn every_order_of_four_steps_with_two_who_look() {
    assert_kinds(&every_order(State::new(false, &BOTH), Most { tabs: 3, panes: 3 }, 4, 6));
    assert_kinds(&every_order(full(&BOTH), Most { tabs: 4, panes: 3 }, 2, 6));
}

#[test]
fn every_order_includes_a_split_that_vacates_a_pane_at_the_bound() {
    let most = Most { tabs: 3, panes: 3 };
    let mut state = State::new(false, &WINDOW);
    let row = a_tab(SessionId::here(1), Kind::Shell, false);
    let beside = To::Edge { pane: PaneId::here(1), at: Direction::Right };
    for to in [To::Side(Side::Main), beside, beside] {
        let step = Change::New { tab: TabId::here(9), row: row.clone(), to, front: Front::Keys, preview: false };
        assert!(state.steps(most).contains(&step));
        state = state.after(&step, By::User(Viewer::Window)).unwrap().named().1;
    }
    let step = Change::Move { tab: TabId::here(2), to: beside, front: Front::Keys };
    let after = state.after(&step, By::User(Viewer::Window)).unwrap();
    assert_eq!(after.whole.layout.panes_of(Side::Main).count(), most.panes);
    assert!(state.steps(most).contains(&step));
}
