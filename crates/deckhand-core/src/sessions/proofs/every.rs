//! Every order of up to six steps with at most four tabs and three panes on each side, beside lists that anybody can check
//! by eye: which strips there are on each side, which tabs are in each, and which of them it shows.
//!
//! From each layout that can be reached, every step is tried once. Two layouts are the same if only the names in them differ,
//! or how large the panes are. **Left out, because the code doesn't look at them there:** left (like up) and down (like
//! right), a preview, the room and the shares (`super::rooms` has these).

use std::collections::HashMap;

use deckhand_protocol::id::Seq;

use super::*;
use crate::{
    engine::UnitNo,
    sessions::{
        membership::{Covers, Numbers},
        repair::mended,
    },
};

const TABS: usize = 4;
const PANES: usize = 3;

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
}

// ---- the lists

#[derive(Debug, Clone, PartialEq)]
struct Strip {
    pane: PaneId,
    tabs: Vec<TabId>,
    shows: Option<TabId>,
}
#[derive(Debug, Clone, PartialEq)]
struct Lists {
    /// Of the main side, and of the files.
    sides: [Vec<Strip>; 2],
    /// The panes, the last used one last.
    recent: Vec<PaneId>,
    /// The tabs that stay, in their order.
    stay: Vec<TabId>,
    covers: Covers,
}
impl Lists {
    fn of(layout: &Layout, covers: Covers) -> Self {
        let strips = |side| layout.panes_of(side).map(|leaf| Strip { pane: leaf.id, tabs: layout.strip(leaf.id).collect(), shows: leaf.shows }).collect();
        let stay = layout.tabs.iter().filter(|member| member.stays).map(|member| member.tab).collect();
        Self { sides: [strips(Side::Main), strips(Side::Files)], recent: layout.used.clone(), stay, covers }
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
        let stay = self.stay.clone();
        let strip = self.strip(pane);
        let first = strip.tabs.iter().filter(|tab| stay.contains(tab)).count();
        let at = match stay.iter().position(|other| *other == tab) {
            Some(rank) => strip.tabs.iter().filter(|other| stay[..rank].contains(other)).count(),
            None => index.map_or(strip.tabs.len(), |index| index as usize).clamp(first, strip.tabs.len()),
        };
        strip.tabs.insert(at, tab);
        if strip.shows.is_none() || front != Front::Behind {
            strip.shows = Some(tab);
        }
        if front == Front::Keys {
            self.uses(pane);
        }
    }
    /// Where it goes. `made`: the name that a new pane has got.
    fn place(&mut self, to: To, made: PaneId) -> (PaneId, Option<u32>) {
        let new = Strip { pane: made, tabs: vec![], shows: None };
        let at = match to {
            To::Pane { pane, index } => return (pane, index),
            To::Side(side) => match self.latest(side as usize) {
                Some(pane) => return (pane, None),
                None => (side as usize, 0),
            },
            To::Edge { pane, at } => {
                let side = self.side_of(pane);
                let place = self.sides[side].iter().position(|strip| strip.pane == pane).unwrap();
                (side, place + usize::from(matches!(at, Direction::Right | Direction::Down)))
            }
        };
        self.sides[at.0].insert(at.1, new);
        self.recent.insert(0, made);
        (made, None)
    }

    /// What comes of it. Nothing, if it is refused. `made`: the name that a new pane gets. `beside`: the pane next to the one
    /// that is taken apart. (The lists don't say which of its two neighbours that is: `super::rooms` does.)
    fn after(&self, step: &Change, by_agent: bool, made: PaneId, beside: Option<PaneId>) -> Option<Self> {
        let now = match step {
            Change::Join(pane) => self.joined(*pane, beside?),
            _ => self.done(step, by_agent, made)?,
        };
        let now = Self { covers: now.covers_after(self, step, by_agent), ..now };
        // An agent leaves the user where they are.
        let keys = self.in_front();
        let may = match step {
            _ if !by_agent => true,
            Change::Close(_) => true,
            Change::Move { tab, .. } if now.side_of(now.with(*tab)) != self.side_of(self.with(*tab)) => false,
            _ => keys.is_none() || now.in_front() == keys,
        };
        may.then_some(now)
    }
    fn done(&self, step: &Change, by_agent: bool, made: PaneId) -> Option<Self> {
        let mut now = self.clone();
        let keys = self.in_front();
        match step {
            Change::New { tab, to, front, stays, .. } => {
                now.stay.extend(stays.then_some(*tab));
                let (pane, index) = now.place(*to, made);
                now.put(*tab, pane, index, *front);
            }
            Change::Move { tab, to, front } => {
                let from = self.with(*tab);
                if matches!(to, To::Edge { pane, .. } if *pane == from) && now.strip(from).tabs.len() == 1 {
                    return None;
                }
                let shown = now.strip(from).shows;
                let (pane, index) = now.place(*to, made);
                now.take(*tab);
                now.put(*tab, pane, index, if keys == Some(*tab) { Front::Keys } else { *front });
                if pane == from && *front == Front::Behind {
                    now.strip(pane).shows = shown;
                }
            }
            Change::Close(closes) => {
                closes.tabs.iter().for_each(|tab| now.take(*tab));
                now.stay.retain(|tab| !closes.tabs.contains(tab));
            }
            Change::Show { tab, keys } => {
                let pane = now.with(*tab);
                now.strip(pane).shows = Some(*tab);
                if *keys {
                    now.uses(pane);
                }
            }
            Change::Focus(pane) => now.uses(*pane),
            Change::Zoom { pane, on } => {
                let side = now.side_of(*pane);
                if by_agent || *on && now.sides[side].len() == 1 {
                    return None;
                }
                if *on {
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
        let strips = &mut now.sides[self.side_of(pane)];
        let place = |of: PaneId| strips.iter().position(|strip| strip.pane == of).expect("both are on one side");
        assert_eq!(place(pane).abs_diff(place(beside)), 1, "{beside} isn't next to {pane}");
        let gone = strips.remove(place(pane));
        gone.tabs.iter().for_each(|tab| now.put(*tab, beside, None, Front::Behind));
        now.strip(beside).shows = gone.shows;
        // (the one name for both, and the later of its two places)
        now.recent.iter_mut().filter(|used| **used == pane).for_each(|used| *used = beside);
        let first = now.recent.iter().position(|used| *used == beside).expect("it was used");
        now.recent.remove(first);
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
    fn covers_after(&self, was: &Self, step: &Change, by_agent: bool) -> Covers {
        let names = |lists: &Self, side: usize| lists.sides[side].iter().map(|strip| strip.pane).collect::<Vec<_>>();
        [0, 1].map(|side| match step {
            Change::Zoom { pane, on } if self.side_of(*pane) == side => on.then_some(*pane),
            _ => {
                let covered = was.covers[side].filter(|_| self.sides[side].len() > 1 && self.latest(side) == was.covers[side]);
                covered.filter(|_| by_agent || names(self, side) == names(was, side))
            }
        })
    }
}

// ---- the search

/// The same with names that go by the place. Two layouts with the same letters are the same.
fn named(mut layout: Layout, covers: Covers) -> (Vec<u8>, Layout, Covers) {
    let panes: Vec<_> = layout.panes().map(|leaf| leaf.id).collect();
    let tabs: Vec<_> = layout.tabs.iter().map(|member| member.tab).collect();
    let place = |pane: PaneId| panes.iter().position(|other| *other == pane).unwrap() as u64 + 1;
    let number = |tab: TabId| tabs.iter().position(|other| *other == tab).unwrap() as u64 + 1;
    let (pane, tab) = (|id| PaneId::here(place(id)), |id| TabId::here(number(id)));

    let covers = covers.map(|covers| covers.map(pane));
    for member in &mut layout.tabs {
        (member.tab, member.pane) = (tab(member.tab), pane(member.pane));
    }
    layout.used.iter_mut().for_each(|used| *used = pane(*used));
    let mut next = 1;
    for tree in [Some(&mut layout.main), layout.files.as_mut()].into_iter().flatten() {
        next = tree.number_splits(next);
        tree.even_out();
        tree.panes_mut().for_each(|leaf| (leaf.id, leaf.shows) = (pane(leaf.id), leaf.shows.map(tab)));
    }

    let id = |id: Seq| id.get() as u8;
    let shape = |tree: &Tree| tree.shape().map(|split| split.map_or(b'p', |across| if across { b'a' } else { b'd' })).collect::<Vec<_>>();
    let mut letters = shape(&layout.main);
    letters.push(b'/');
    letters.extend(layout.files.iter().flat_map(shape));
    letters.extend(layout.panes().map(|leaf| leaf.shows.map_or(0, |tab| id(tab.local))));
    letters.push(b'/');
    letters.extend(layout.tabs.iter().flat_map(|member| [id(member.pane.local), u8::from(member.stays)]));
    letters.push(b'/');
    letters.extend(layout.used.iter().map(|used| id(used.local)));
    letters.extend(covers.iter().map(|pane| pane.map_or(0, |pane| id(pane.local))));
    (letters, layout, covers)
}

/// All that somebody can do to it.
fn steps(layout: &Layout) -> Vec<Change> {
    let panes: Vec<_> = layout.panes().map(|leaf| leaf.id).collect();
    let tabs: Vec<_> = layout.tabs.iter().map(|member| member.tab).collect();
    let mut places = vec![To::Side(Side::Main), To::Side(Side::Files)];
    for pane in &panes {
        places.extend([None, Some(0), Some(1), Some(2)].map(|index| To::Pane { pane: *pane, index }));
        let has_room = layout.side_of(*pane).is_some_and(|side| layout.panes_of(side).count() < PANES);
        places.extend([Direction::Right, Direction::Up].into_iter().filter(|_| has_room).map(|at| To::Edge { pane: *pane, at }));
    }
    let ways: Vec<_> = places.iter().flat_map(|to| [Front::Behind, Front::Shown, Front::Keys].map(|front| (*to, front))).collect();
    let mut steps = vec![];
    if tabs.len() < TABS {
        let (tab, row) = (TabId::here(9), a_tab(1));
        let new = |(to, front, stays)| Change::New { tab, row: row.clone(), to, front, stays, preview: false };
        steps.extend(ways.iter().flat_map(|(to, front)| [(*to, *front, false), (*to, *front, true)]).map(new));
    }
    for tab in &tabs {
        steps.extend(ways.iter().map(|(to, front)| Change::Move { tab: *tab, to: *to, front: *front }));
        steps.extend([false, true].map(|keys| Change::Show { tab: *tab, keys }));
        steps.push(Change::Close(closes([*tab], None)));
    }
    for pane in &panes {
        steps.extend([Change::Join(*pane), Change::Focus(*pane), Change::Zoom { pane: *pane, on: true }, Change::Zoom { pane: *pane, on: false }]);
    }
    steps.push(Change::Close(closes(tabs, Some(SessionId::here(1)))));
    steps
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

type Found = HashMap<Vec<u8>, (Layout, Covers, u64)>;
#[derive(Default)]
struct Tried {
    found: Found,
    /// So many orders end with a step from here, and so many of those are refused.
    orders: u64,
    refused: u64,
    /// Steps that were looked at.
    steps: u64,
    /// Which kinds of step were done, and which were refused: the user's, and an agent's.
    kinds: BTreeSet<(&'static str, bool, bool)>,
}
impl Tried {
    fn reach(&mut self, layout: Layout, covers: Covers, orders: u64) {
        let (letters, layout, covers) = named(layout, covers);
        self.found.entry(letters).or_insert((layout, covers, 0)).2 += orders;
    }
    /// `goes_on`: there are steps after this one.
    fn from(&mut self, layout: &Layout, covers: Covers, orders: u64, goes_on: bool) {
        let lists = Lists::of(layout, covers);
        for (step, by_agent) in steps(layout).iter().flat_map(|step| [(step, false), (step, true)]) {
            let mut new = Next(20);
            let done = layout.after(covers, step, by_agent, None, &mut new);
            // (the first name that was given is the pane's)
            let beside = if let Change::Join(pane) = step { layout.side_of(*pane).and_then(|side| layout.tree(side)?.beside(*pane)) } else { None };
            let should = lists.after(step, by_agent, PaneId::here(21), beside);
            let is_right = done.as_ref().ok().map(|(now, covers)| Lists::of(now, *covers)) == should && done.as_ref().is_ok_and(|(now, _)| now.check().is_ok()) == done.is_ok();
            assert!(is_right, "{step:?} by an agent: {by_agent}, from\n{lists:#?}\ncomes to\n{done:#?}\nand should to\n{should:#?}");
            (self.steps, self.orders) = (self.steps + 1, self.orders + orders);
            self.kinds.insert((kind(step), by_agent, done.is_ok()));
            match done {
                Ok((now, covers)) if goes_on => self.reach(now, covers, orders),
                Ok(_) => {}
                Err(_) => self.refused += orders,
            }
        }
        // The core starts anew. What is stored is right, so nothing is changed, and nothing covers anything.
        let tabs: Vec<_> = layout.tabs.iter().rev().map(|member| member.tab).collect();
        assert_eq!(&mended(layout, false, &tabs, &mut Next(20)), layout);
        (self.steps, self.orders) = (self.steps + 1, self.orders + orders);
        if goes_on {
            self.reach(layout.clone(), Covers::default(), orders);
        }
    }
    fn join(&mut self, other: Self) {
        for (letters, (layout, covers, orders)) in other.found {
            self.found.entry(letters).or_insert((layout, covers, 0)).2 += orders;
        }
        (self.orders, self.refused, self.steps) = (self.orders + other.orders, self.refused + other.refused, self.steps + other.steps);
        self.kinds.extend(other.kinds);
    }
}

fn every_order(from: (Layout, Covers), of: usize, threads: usize) -> Tried {
    let mut all = Tried::default();
    all.reach(from.0, from.1, 1);
    let mut from: BTreeSet<Vec<u8>> = BTreeSet::new();
    for step in 1..=of {
        from.extend(all.found.keys().cloned());
        let now: Vec<_> = std::mem::take(&mut all.found).into_values().collect();
        std::thread::scope(|scope| {
            let parts = now.chunks(now.len().div_ceil(threads)).map(|part| {
                scope.spawn(move || {
                    let mut tried = Tried::default();
                    part.iter().for_each(|(layout, covers, orders)| tried.from(layout, *covers, *orders, step < of));
                    tried
                })
            });
            parts.collect::<Vec<_>>().into_iter().for_each(|part| all.join(part.join().unwrap()));
        });
    }
    println!("{} orders of up to {of} steps ({} end with a refusal): {} steps, from {} layouts", all.orders, all.refused, all.steps, from.len());
    all
}
fn assert_kinds(tried: &Tried) {
    let kinds: Vec<_> = tried.kinds.iter().copied().collect();
    // With ids that are there the user is never refused these.
    let never_refused = ["new", "close", "show", "focus"];
    for kind in ["new", "move", "close", "join", "show", "focus", "zoom"] {
        for by_agent in [false, true] {
            assert_eq!(kinds.contains(&(kind, by_agent, true)), !(by_agent && kind == "zoom"), "{kind} by an agent: {by_agent}");
            let never = kind == "close" || !by_agent && never_refused.contains(&kind);
            assert_eq!(kinds.contains(&(kind, by_agent, false)), !never, "{kind} by an agent: {by_agent} is refused");
        }
    }
}

fn nothing() -> (Layout, Covers) {
    (Layout::empty(PaneId::here(1)), Covers::default())
}
/// Four tabs: one that stays and another beside it, one below them that covers these, and a file.
fn full() -> (Layout, Covers) {
    let new = |tab, to, stays| Change::New { tab: TabId::here(tab), row: a_tab(1), to, front: Front::Keys, stays, preview: false };
    let below = To::Edge { pane: PaneId::here(1), at: Direction::Down };
    let steps =
        [new(1, To::Side(Side::Main), true), new(2, To::Side(Side::Main), false), new(3, To::Side(Side::Files), false), new(4, below, false), Change::Zoom { pane: PaneId::here(12), on: true }];
    let mut ids = Next(10);
    steps.iter().fold(nothing(), |(layout, covers), step| layout.after(covers, step, false, None, &mut ids).unwrap())
}

#[test]
fn every_order_of_a_few_steps_does_what_the_lists_say() {
    assert_kinds(&every_order(nothing(), 3, 2));
    assert_kinds(&every_order(full(), 2, 2));
}
/// `cargo test --release -p deckhand-core --lib -- --ignored --nocapture every_order_of_six`
#[test]
#[ignore = "two minutes in a release build"]
fn every_order_of_six_steps_does_what_the_lists_say() {
    assert_kinds(&every_order(nothing(), 6, 6));
}

#[test]
fn every_order_includes_a_split_that_vacates_a_pane_at_the_bound() {
    let mut layout = Layout::empty(PaneId::here(1));
    let mut new = Next(20);
    for id in 1..=3 {
        layout.adopt(TabId::here(id));
    }
    for id in [2, 3] {
        let step = Change::Move {
            tab: TabId::here(id),
            to: To::Edge { pane: PaneId::here(1), at: Direction::Right },
            front: Front::Keys,
        };
        layout = layout.after(Covers::default(), &step, false, None, &mut new).unwrap().0;
    }
    let step = Change::Move {
        tab: TabId::here(2),
        to: To::Edge { pane: PaneId::here(1), at: Direction::Right },
        front: Front::Keys,
    };
    let (after, _) = layout.after(Covers::default(), &step, false, None, &mut new).unwrap();
    assert_eq!(after.panes_of(Side::Main).count(), PANES);
    assert!(steps(&layout).contains(&step));
}
